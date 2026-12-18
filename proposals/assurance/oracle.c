#include <stdint.h>
#include <stdio.h>
extern int64_t choose(int64_t,int64_t,int64_t,int64_t,int64_t,int64_t);
static int valid(int year,int revision,int id){
 return revision==3 && ((year==2014 && (id==7||id==9))||(year==2015 && id==8));
}
int main(void){
 int ids[]={0,7,8,9,42};
 int64_t scores[]={INT64_MIN,0,INT64_MAX};
 int count=0;
 for(int y=2013;y<=2015;y++)for(int rev=2;rev<=4;rev++)
 for(int i=0;i<5;i++)for(int j=0;j<5;j++)for(int k=0;k<3;k++){
   int a=ids[i],b=ids[j],l=valid(y,rev,a),r=valid(y,rev,b);
   int expected=l&&(!r||k<=1)?a:r?b:0;
   if(choose(y,rev,a,0,b,scores[k])!=expected)return 1;
   count++;
 }
 printf("%d native ABI checks passed\n",count);
}
